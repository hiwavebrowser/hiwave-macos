//! An attached MediaSource's revision ([`DomBindings::mse_at`]): the element asks for the status again only when
//! that is another one, so everything that changes what the status says has to give a new one.

use super::web_mse_tests::{append, ev, fixture, give, rig_opened, AV};
use super::*;

/// What the element would read, and the revision it goes by.
fn told(b: &DomBindings, id: u32) -> (Option<u64>, Option<String>) {
    (b.mse_at(id, 0.0), b.mse_status(id, true).unwrap())
}

fn attached() -> (DomBindings, u32) {
    let b = rig_opened(&[AV], |b| {
        let url = ev(b, "URL.createObjectURL(ms)");
        b.mse_attach(0, &url).unwrap().flatten().expect("attached");
    });
    (b, 1)
}

fn run(b: &DomBindings, script: &str) {
    b.evaluate(script).unwrap();
    b.run_timers(0, 1_000).unwrap();
}

/// `change` is one that the element reads, and it is told.
fn is_told(b: &DomBindings, id: u32, name: &str, change: impl FnOnce()) {
    let before = told(b, id);
    change();
    let after = told(b, id);
    assert_ne!(before.1, after.1, "{name} changes nothing the element reads");
    assert_ne!(before.0, after.0, "{name}: no new revision, {:?} -> {:?}", before.1, after.1);
}

#[test]
fn everything_that_changes_the_status_gives_a_new_revision() {
    let (b, id) = attached();
    for n in 1..=4 {
        give(&b, &format!("s{n}"), fixture(&format!("av/seg{n}.m4s")));
    }
    let end = || run(&b, "ms.endOfStream()");
    is_told(&b, id, "an init segment", || append(&b, 0, "av/init.mp4"));
    is_told(&b, id, "a media segment", || append(&b, 0, "av/seg1.m4s"));
    is_told(&b, id, "a duration", || run(&b, "ms.duration = 60"));
    is_told(&b, id, "data at an offset", || run(&b, "sbs[0].timestampOffset = 8; append(0, 's1')"));
    is_told(&b, id, "a removal", || run(&b, "sbs[0].remove(8, 20)"));
    is_told(&b, id, "the end of the stream", end);
    // Each of these opens an ended MediaSource again at once.
    for reopens in [
        "sbs[0].timestampOffset = 0",
        "sbs[0].mode = 'segments'",
        "sbs[0].changeType('video/mp4; codecs=\"avc1.42C00A, mp4a.40.2\"')",
        "append(0, 's2')",
        "sbs[0].remove(0, 0.1)",
    ] {
        is_told(&b, id, reopens, || drop(b.evaluate(reopens).unwrap()));
        b.run_timers(0, 1_000).unwrap();
        end();
    }
    let mut bad = fixture("av/seg3.m4s");
    bad[8..64].fill(0xff);
    give(&b, "bad", bad);
    run(&b, "sbs[0].timestampOffset = 0");
    is_told(&b, id, "data that does not parse", || run(&b, "append(0, 'bad')"));
    is_told(&b, id, "a SourceBuffer taken away", || run(&b, "ms.removeSourceBuffer(sbs[0])"));
    is_told(&b, id, "a detach", || b.mse_detach(id).unwrap());
}

/// An append makes room at once, before its data is taken: what was buffered is gone from then on. Room is made
/// up to the position the element told.
#[test]
fn data_that_makes_room_gives_a_new_revision() {
    let (b, id) = attached();
    append(&b, 0, "av/init.mp4");
    for n in 1..=4 {
        give(&b, &format!("s{n}"), fixture(&format!("av/seg{n}.m4s")));
    }
    run(&b, "var n = 0, thrown = null; function more() { try { append(0, 's' + (n % 4 + 1)); n++; } catch (e) { thrown = e.name; } }");
    while ev(&b, "thrown === null") == "true" {
        run(&b, "if (n && n % 4 === 0) sbs[0].timestampOffset = n; more()");
        assert_ne!(ev(&b, "n"), "5000", "never full");
    }
    assert_eq!(ev(&b, "thrown"), "QuotaExceededError");
    let before = b.mse_status(id, true).unwrap();
    let revision = b.mse_at(id, 100.0);
    b.evaluate("thrown = null; more()").unwrap();
    assert_eq!(ev(&b, "thrown === null"), "true", "no room at 100 s");
    assert_ne!(b.mse_status(id, true).unwrap(), before, "no data went");
    assert_ne!(b.mse_at(id, 100.0), revision, "the data that went is not told");
}

#[test]
fn reading_and_playing_on_give_no_new_revision() {
    let (b, id) = attached();
    append(&b, 0, "av/init.mp4");
    append(&b, 0, "av/seg1.m4s");
    let revision = b.mse_at(id, 0.0);
    assert!(revision.is_some());
    run(&b, "[sbs[0].buffered.length, ms.duration, ms.readyState, sbs[0].mode, MediaSource.isTypeSupported('video/mp4')]");
    b.mse_status(id, true).unwrap();
    assert_eq!(b.mse_at(id, 0.5), revision);
}
