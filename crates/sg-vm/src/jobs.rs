//! The queue of jobs, and what the library's promises and the interpreter's `await` know of each other.
//!
//! A job is an object of the library's: slot 0 is the job after it, and the rest is [`Promises::run`]'s to read. The
//! first and the last are two registers of the realm, so everything that waits is alive, and counts on the heap like
//! any other object: the queue has no limit of its own.
use crate::interp::{intrinsic, Halt, Vm};
use crate::scope::{Local, Scope};
use crate::store::{Store, Word};

/// A job's slot for the one after it, `undefined` in the last.
const NEXT: u8 = 0;

/// What the library does for the interpreter, so that it need not know the library ([`Vm::set_promises`]). In a realm
/// without the library each stops the program.
pub struct Promises<S: Store> {
    /// Runs one job, which is in the queue no more. An exception is one no promise takes: the host reports it.
    pub run: for<'v> fn(&Scope<'v, S>, Local<'_>) -> Result<(), Halt>,
    /// A new promise of the realm's own `Promise`.
    pub make: for<'s, 'v> fn(&'s Scope<'v, S>) -> Result<Local<'s>, Halt>,
    /// Resolves a promise with a value, as the function given to an executor does. The caller sees to it that this
    /// or `reject` happens once.
    pub resolve: for<'v> fn(&Scope<'v, S>, Local<'_>, Local<'_>) -> Result<(), Halt>,
    pub reject: for<'v> fn(&Scope<'v, S>, Local<'_>, Local<'_>) -> Result<(), Halt>,
    /// `await`: once the value (first) is settled, a job hands the suspended function (second) to [`Resume`].
    pub wait: for<'v> fn(&Scope<'v, S>, Local<'_>, Local<'_>) -> Result<(), Halt>,
}

impl<S: Store> Clone for Promises<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: Store> Copy for Promises<S> {}

/// Goes on with a suspended function: the value it waited for, and whether it is thrown there.
pub type Resume<S> = for<'v> fn(&Scope<'v, S>, Local<'_>, Local<'_>, bool) -> Result<(), Halt>;

const MISSING: Halt = Halt::Unsupported("a promise in a realm without the library");

impl<S: Store> Promises<S> {
    pub(crate) fn missing() -> Self {
        fn one<S: Store>(_: &Scope<'_, S>, _: Local<'_>) -> Result<(), Halt> {
            Err(MISSING)
        }
        fn two<S: Store>(_: &Scope<'_, S>, _: Local<'_>, _: Local<'_>) -> Result<(), Halt> {
            Err(MISSING)
        }
        fn make<'s, S: Store>(_: &'s Scope<'_, S>) -> Result<Local<'s>, Halt> {
            Err(MISSING)
        }
        Promises { run: one, make, resolve: two, reject: two, wait: two }
    }
}

impl<S: Store> Vm<S> {
    /// The library calls this once, when it is installed.
    pub fn set_promises(&self, promises: Promises<S>) {
        self.promises.set(promises);
    }

    pub fn promises(&self) -> Promises<S> {
        self.promises.get()
    }

    /// Says how a suspended function goes on.
    pub fn set_resume(&self, resume: Resume<S>) {
        self.resume.set(resume);
    }

    /// Runs jobs, those that jobs add included, until none is left. Called while it runs, from native code in a job, it
    /// does nothing: the outer one goes on with what was added.
    ///
    /// - [`Halt::Throw`]: a job threw and no promise takes it. The others still wait: the host reports the exception
    ///   and calls again.
    /// - Any other halt: **every job that still waits is dropped.** An endless row of jobs that the interrupt word stopped
    ///   would otherwise go on at the next turn. That turn starts with an empty queue, and jobs added to it run.
    pub fn run_jobs(&self) -> Result<(), Halt> {
        self.run_jobs_while(|| true)
    }

    /// Like run_jobs, checking the host budget before each queued job. A false
    /// result interrupts this drain and discards pending work as for any interrupt.
    pub fn run_jobs_while(&self, mut allow: impl FnMut() -> bool) -> Result<(), Halt> {
        if self.running_jobs.replace(true) {
            return Ok(());
        }
        let _stack_guard = self.enter_stack();
        let end = loop {
            let cx = self.scope();
            match self.take_job(&cx).and_then(|job| match job {
                Some(job) => {
                    if !allow() {
                        return Err(Halt::Interrupted);
                    }
                    // A job may call nothing, and a row of them must still come to the interrupt word.
                    cx.charge(1)?;
                    (self.promises.get().run)(&cx, job).map(|()| true)
                }
                None => Ok(false),
            }) {
                Ok(true) => {}
                Ok(false) => break Ok(()),
                Err(halt) => break Err(halt),
            }
        };
        self.running_jobs.set(false);
        if matches!(end, Err(halt) if halt != Halt::Throw) {
            self.drop_jobs();
        }
        end
    }

    /// Drops every job that waits.
    pub fn drop_jobs(&self) {
        for end in [intrinsic::FIRST_JOB, intrinsic::LAST_JOB] {
            self.store.registers()[end].set(S::V::undefined());
        }
    }

    fn take_job<'s>(&self, cx: &'s Scope<'_, S>) -> Result<Option<Local<'s>>, Halt> {
        let registers = self.store.registers();
        if registers[intrinsic::FIRST_JOB].get().is_undefined() {
            return Ok(None);
        }
        let job = cx.root(registers[intrinsic::FIRST_JOB].get())?;
        let next = self.store.slot(cx.peek(job), NEXT);
        registers[intrinsic::FIRST_JOB].set(next);
        if next.is_undefined() {
            registers[intrinsic::LAST_JOB].set(next);
        }
        cx.set_slot(job, NEXT, cx.undefined());
        Ok(Some(job))
    }
}

impl<S: Store> Scope<'_, S> {
    /// Puts jobs at the end of the queue: `first`, those that follow it by their slot 0, and `last`. It takes the same
    /// time for one and for a million, and neither allocates nor fails. None of them may wait in the queue already: the
    /// list would lose what comes after it. A debug build looks at each.
    pub fn enqueue(&self, first: Local, last: Local) {
        debug_assert!(
            self.is_new_list(first, last),
            "a job that waits already, or a list that does not end with its last"
        );
        let registers = self.store().registers();
        let end = registers[intrinsic::LAST_JOB].get();
        if end.is_undefined() {
            registers[intrinsic::FIRST_JOB].set(self.peek(first));
        } else {
            self.store().set_slot(end, NEXT, self.peek(first));
        }
        registers[intrinsic::LAST_JOB].set(self.peek(last));
    }

    /// Whether the jobs from `first` on end with `last` and none of them is in the queue. From one that is, the way leads
    /// to the queue's last.
    fn is_new_list(&self, first: Local, last: Local) -> bool {
        let (store, end) = (self.store(), self.store().registers()[intrinsic::LAST_JOB].get());
        let same = |a: S::V, b: S::V| a.bits() == b.bits();
        let mut job = self.peek(first);
        loop {
            if !end.is_undefined() && same(job, end) {
                return false;
            }
            let next = store.slot(job, NEXT);
            if next.is_undefined() {
                return same(job, self.peek(last));
            }
            job = next;
        }
    }

    /// Goes on with a suspended function, for the job that waited for it.
    pub fn resume(&self, suspended: Local, value: Local, throws: bool) -> Result<(), Halt> {
        (self.vm().resume.get())(self, suspended, value, throws)
    }
}
