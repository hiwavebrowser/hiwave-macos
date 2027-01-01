//! What is queued while the output has not answered yet, which a real one leaves to chance. That it does what
//! is asked of it: `rustkit_media::audio_queue`, and with a page `media_mse_audio_reserve_tests`.

use super::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
struct Out {
    time: Cell<f64>,
    answer: Rc<Cell<Option<bool>>>,
    asked: RefCell<Vec<f64>>,
}

impl Output for Out {
    fn time(&self) -> f64 {
        self.time.get()
    }

    fn cut_from(&self, at: f64) -> Answer {
        self.asked.borrow_mut().push(at);
        self.answer.set(None);
        let answer = self.answer.clone();
        Box::new(move || answer.get())
    }

    /// Four frames a buffer.
    fn enqueue(&self, frames: &[&CodedFrame], queued: &mut dyn FnMut(f64, f64)) {
        for b in frames.chunks(4) {
            let last = b[b.len() - 1];
            queued(b[0].pts, last.pts + last.duration);
        }
    }
}

/// Ten seconds of frames of 1/8 s, all queued, the position at 1.
fn queued() -> (Out, SoundQueue, Vec<CodedFrame>, f64) {
    let frame = |k: u32| CodedFrame {
        pts: f64::from(k) / 8.0,
        dts: f64::from(k) / 8.0,
        duration: 0.125,
        sync: true,
        config: 0,
        nr: u64::from(k),
        data: Box::new([1]),
    };
    let (out, mut queue, mut fed_to) = (Out::default(), SoundQueue::default(), 0.0);
    let frames: Vec<_> = (0..80).map(frame).collect();
    feed(&out, &mut queue, &frames, &mut fed_to);
    out.time.set(1.0);
    assert_eq!(fed_to, 10.0);
    (out, queue, frames, fed_to)
}

fn feed(out: &Out, queue: &mut SoundQueue, frames: &[CodedFrame], fed_to: &mut f64) {
    queue.feed(out, &frames.iter().collect::<Vec<_>>(), fed_to);
}

#[test]
fn nothing_is_queued_past_a_cut_before_the_answer() {
    let (out, mut queue, frames, mut to) = queued();
    assert_eq!(queue.step(&out, Some(6.3), 1.0, &mut to, true), Queue::Goes);
    assert_eq!((out.asked.borrow().clone(), to), (vec![6.0], 6.0), "at the start of a buffer");
    for _ in 0..3 {
        feed(&out, &mut queue, &frames, &mut to);
        assert_eq!(to, 6.0);
        assert_eq!(queue.step(&out, None, 1.0, &mut to, true), Queue::Goes);
    }
    out.answer.set(Some(true));
    assert_eq!(queue.step(&out, None, 1.0, &mut to, true), Queue::Goes);
    feed(&out, &mut queue, &frames, &mut to);
    assert_eq!((to, out.asked.borrow().len()), (10.0, 1));
}

#[test]
fn an_earlier_cut_while_waiting_follows_the_answer() {
    let (out, mut queue, _, mut to) = queued();
    queue.step(&out, Some(6.3), 1.0, &mut to, true);
    assert_eq!(queue.step(&out, Some(8.0), 1.0, &mut to, true), Queue::Goes);
    assert_eq!(queue.step(&out, Some(4.0), 1.0, &mut to, true), Queue::Goes);
    assert_eq!(out.asked.borrow().len(), 1);
    out.answer.set(Some(true));
    assert_eq!(queue.step(&out, None, 1.0, &mut to, true), Queue::Goes);
    assert_eq!((out.asked.borrow().clone(), to), (vec![6.0, 4.0], 4.0));
}

#[test]
fn a_refusal_has_all_of_it_queued_again() {
    let (out, mut queue, _, mut to) = queued();
    queue.step(&out, Some(2.0), 1.0, &mut to, true);
    out.answer.set(Some(false));
    assert_eq!(queue.step(&out, None, 1.0, &mut to, true), Queue::Refill);
    queue.emptied();
    assert_eq!(queue.step(&out, None, 1.0, &mut to, true), Queue::Goes);
}

/// A seek while the answer is not there: the late one may still take what is queued from the cut on.
#[test]
fn an_output_emptied_while_it_has_not_answered_is_filled_up_to_the_cut() {
    for answer in [true, false] {
        let (out, mut queue, frames, mut to) = queued();
        queue.step(&out, Some(6.0), 1.0, &mut to, true);
        queue.emptied();
        to = 3.0;
        feed(&out, &mut queue, &frames, &mut to);
        assert_eq!(to, 6.0);
        out.answer.set(Some(answer));
        assert_eq!(queue.step(&out, None, 3.0, &mut to, true), Queue::Goes, "answer {answer}");
        feed(&out, &mut queue, &frames, &mut to);
        assert_eq!(to, 10.0);
    }
}

/// Other sound went after that, in the part that was queued anew: it goes once the first answer is there.
#[test]
fn a_cut_after_a_seek_while_waiting_follows_the_answer() {
    let (out, mut queue, frames, mut to) = queued();
    queue.step(&out, Some(6.0), 1.0, &mut to, true);
    queue.emptied();
    to = 2.0;
    feed(&out, &mut queue, &frames, &mut to);
    assert_eq!(queue.step(&out, Some(5.0), 2.0, &mut to, true), Queue::Goes);
    assert_eq!(out.asked.borrow().len(), 1);
    out.answer.set(Some(false));
    assert_eq!(queue.step(&out, None, 2.0, &mut to, true), Queue::Goes);
    assert_eq!((out.asked.borrow().clone(), to), (vec![6.0, 5.0], 5.0));
}

#[test]
fn a_cut_near_the_position_or_in_an_output_that_is_not_heard_is_not_asked_for() {
    for (at, plays) in [(1.1, true), (6.0, false)] {
        let (out, mut queue, _, mut to) = queued();
        assert_eq!(queue.step(&out, Some(at), 1.0, &mut to, plays), Queue::Refill);
        assert!(out.asked.borrow().is_empty());
    }
    let (out, mut queue, _, mut to) = queued();
    assert_eq!(queue.step(&out, Some(10.0), 1.0, &mut to, true), Queue::Goes, "past all that is queued");
    assert!(out.asked.borrow().is_empty());
}

#[test]
fn an_output_that_does_not_answer_is_given_up() {
    let (out, mut queue, _, mut to) = queued();
    queue.step(&out, Some(6.0), 1.0, &mut to, true);
    queue.asked.as_mut().unwrap().since = Instant::now().checked_sub(ANSWER * 2).unwrap();
    assert_eq!(queue.step(&out, None, 1.0, &mut to, true), Queue::Lost);
}
