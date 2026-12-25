//! The functions of the global object: its lists, and what must stop while it is not built.
use super::*;

/// What this part lacks must stop the program instead of answering. A program leaves the list when the part answers
/// it, and goes into a recorded list.
const MUST_STOP: &[&str] = &[
    "print(parseInt('12'));",
];

#[test]
fn what_global_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}
