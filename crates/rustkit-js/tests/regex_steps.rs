//! A regular expression reads the interrupt word as it works, as a loop does at its back-edges
//! (third_party/regress/PATCHES.md, `regex-steps`). Each case here takes longer than anyone would wait, so it runs
//! on its own thread and the test fails if it is still running after ten seconds.
#![cfg(feature = "boa")]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use boa_engine::error::{EngineError, RuntimeLimitError};
use boa_engine::{Context, Source};

const TURN: u64 = 7;

/// Runs `slow` with the word set to `value` 100 ms in, then `after` in the same context. `None` if it did not end.
fn stopped(slow: &'static str, value: u64, after: &'static str) -> Option<(bool, String)> {
    let (tell, hear) = mpsc::channel();
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(move || {
            let word = Arc::new(AtomicU64::new(0));
            let mut context = Context::default();
            context.set_interrupt_word(Some(word.clone()));
            context.set_interrupt_turn(TURN);
            let setter = std::thread::spawn({
                let word = word.clone();
                move || {
                    std::thread::sleep(Duration::from_millis(100));
                    word.store(value, Ordering::Relaxed);
                }
            });
            let result = context.eval(Source::from_bytes(slow));
            let interrupted = result
                .is_err_and(|e| matches!(e.as_engine(), Some(EngineError::RuntimeLimit(RuntimeLimitError::Interrupted))));
            setter.join().unwrap();
            word.store(0, Ordering::Relaxed);
            let after = context.eval(Source::from_bytes(after)).expect("the context still works");
            let _ = tell.send((interrupted, after.to_string(&mut context).unwrap().to_std_string_escaped()));
        })
        .unwrap();
    hear.recv_timeout(Duration::from_secs(10)).ok()
}

/// One for each way the matcher spends time.
const SLOW: [(&str, &str); 17] = [
    ("nested loops", "/^(a+)+$/.test('a'.repeat(42) + '!')"),
    ("a UTF-16 input", "/^(a+)+$/.test('a'.repeat(42) + '\\u4e2d')"),
    ("the u flag", "/^(a+)+$/u.test('a'.repeat(42) + '\\u{1f600}')"),
    ("a sticky regex", "/(a+)+$/y.test('a'.repeat(42) + '!')"),
    ("a global match", "('a'.repeat(42) + '!').match(/(a+)+$/g)"),
    ("replace", "('a'.repeat(42) + '!').replace(/(a+)+$/, 'x')"),
    ("split", "('a'.repeat(42) + '!').split(/(a+)+$/)"),
    ("alternatives", "/^(a|a)*$/.test('a'.repeat(60) + '!')"),
    ("lazy loops", "/^(a+?)+?$/.test('a'.repeat(42) + '!')"),
    ("inside a lookahead", "/(?=(a+)+$)a/.test('a'.repeat(42) + '!')"),
    ("inside a negative lookahead", "/^(?!(a+)+$)/.test('a'.repeat(42) + '!')"),
    ("inside a lookbehind", "/(?<=^(a+)+)!/.test('b' + 'a'.repeat(42) + '!')"),
    ("long runs from every start", "/a*a*b/.test('a'.repeat(100000))"),
    ("runs below their minimum", "/a{9999999}/.test('a'.repeat(9999998))"),
    ("lazy runs below their minimum", "/a{9999999,}?/.test('a'.repeat(9999998))"),
    ("runs below their minimum, backwards", "(r = /(?<=a{9999999})b?/g, r.lastIndex = 5000000, r.test('a'.repeat(9999998)))"),
    ("many short matches without exec", "(RegExp.prototype.exec = undefined, 'a'.repeat(60000000).split(/b/))"),
];

#[test]
fn a_slow_match_ends_when_the_word_names_its_turn_and_nothing_catches_it() {
    let mut wrong = Vec::new();
    for (name, slow) in SLOW {
        for value in [TURN, u64::MAX] {
            let source: &'static str =
                format!("var r, seen = 'nothing'; try {{ seen = 'returned ' + {slow}; }} catch (e) {{ seen = 'caught'; }}").leak();
            match stopped(source, value, "seen") {
                Some((true, seen)) if seen == "nothing" => {}
                other => wrong.push(format!("{name}, word {value}: {other:?}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), 2 * SLOW.len(), wrong.join("\n"));
}

#[test]
fn a_stopped_match_leaves_the_regex_as_it_was() {
    let slow = "var r = /(a+)+$/g; r.lastIndex = 3; RegExp.$1; r.exec('a'.repeat(42) + '!')";
    let after = "[r.lastIndex, /b(c)/.exec('abc')[1], RegExp.$1, 'a1b22'.replace(/\\d+/g, '#')].join()";
    assert_eq!(stopped(slow, TURN, after), Some((true, "3,c,c,a#b#".to_string())));
}

/// Another turn's id is not this one's, and a match that ends by itself answers as before.
#[test]
fn a_match_that_is_not_stopped_gives_its_answer() {
    let long = "[/^(a+)+$/.test('a'.repeat(22) + '!'), /(a*)*b/.exec('a'.repeat(18) + 'b')[0].length, \
        'x'.repeat(200000).replace(/x/g, 'y').length, /y*z/.test('y'.repeat(3000))].join()";
    let source: &'static str = format!("var r, seen = {long};").leak();
    assert_eq!(stopped(source, TURN - 1, "seen"), Some((false, "false,19,200000,false".to_string())));
}
