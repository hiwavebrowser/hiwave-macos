//! `String`: its lists, and what must stop while it is not built.
use super::*;

/// What this part lacks must stop the program instead of answering. A program leaves the list when the part answers
/// it, and goes into a recorded list.
const MUST_STOP: &[&str] = &[
    "print('abc'.toUpperCase());",
    "print(typeof 'abc'.split);",
    "print('abc'.constructor === Object);",
    "print('' + Object('s'));",
    "'use strict'; try { 'str'.trim = 1; print('assigned'); } catch (e) { print('threw'); }",
    "var s = 'str'; s.trim = 1; print('kept going');",
    "print(Object.isFrozen(Object.seal(String.prototype)));",
];

#[test]
fn what_string_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}
